<!--
	Lettres d'un compte et dé-lettrage. Le dé-lettrage est une rupture ajoutée avec son motif :
	jamais une suppression. L'interface ne devine pas la règle de clôture : elle envoie la demande
	et affiche le refus du serveur (409 `lettrage_exercice_clos`).
-->
<script lang="ts">
	import { tick } from 'svelte';
	import type { ErreurApi } from '#lib/api/erreurs.ts';
	import {
		MOTIF_RUPTURE_OCTETS_MAX,
		type Lettrage,
		type LigneLettrable,
		type RefLigne
	} from '#lib/api/lettrage.ts';
	import { longueurOctets } from '#lib/api/texte.ts';
	import MessageMetier from '#lib/composants/MessageMetier.svelte';
	import { afficherDate } from '#lib/dates.ts';
	import { afficherMontant } from '#lib/editions-affichage.ts';
	import { chercher } from '#lib/i18n/index.ts';
	import { lettragesTries } from '#lib/lettrage.ts';
	import { motifSur } from '#lib/parametres-fiscaux.ts';
	import type { Regional } from '#lib/regional.ts';
	import '#lib/styles/editions.css';

	interface Props {
		lettrages: readonly Lettrage[];
		/** Lignes connues du compte, pour nommer les lignes d'un lien. */
		lignes: readonly LigneLettrable[];
		regional: Regional;
		peutRompre: boolean;
		compte: string;
		/** Demande de rupture : rend l'erreur du serveur, ou `null` si elle est enregistrée. */
		surRompre: (lettrage: string, motif: string) => Promise<ErreurApi | null>;
	}

	let { lettrages, lignes, regional, peutRompre, compte, surRompre }: Props = $props();

	let choisi = $state<string | null>(null);
	let motif = $state('');
	let erreur = $state<ErreurApi | null>(null);
	let motifInvalide = $state(false);
	let enCours = $state(false);
	let champMotif = $state<HTMLTextAreaElement>();

	const tries = $derived(lettragesTries(lettrages));
	const octets = $derived(longueurOctets(motif));
	const courant = $derived(tries.find((l) => l.id === choisi) ?? null);

	function nomLigne(r: RefLigne): string {
		const l = lignes.find((x) => x.ecriture === r.ecriture && x.position === r.position);
		return l === undefined
			? `${r.ecriture.slice(0, 8)}… n° ${r.position}`
			: `${l.numero} n° ${r.position}`;
	}

	async function ouvrir(l: Lettrage): Promise<void> {
		choisi = l.id;
		motif = '';
		erreur = null;
		motifInvalide = false;
		await tick();
		champMotif?.focus();
	}

	function fermer(): void {
		choisi = null;
		erreur = null;
	}

	async function confirmer(evenement: SubmitEvent): Promise<void> {
		evenement.preventDefault();
		if (choisi === null) return;
		motifInvalide = !motifSur(motif);
		if (motifInvalide) {
			champMotif?.focus();
			return;
		}
		enCours = true;
		try {
			erreur = await surRompre(choisi, motif);
			if (erreur === null) fermer();
		} finally {
			enCours = false;
		}
	}

	const origine = (o: string) => chercher(`lettrage.origine.${o}`) ?? o;
</script>

{#if tries.length > 0}
	<div class="defilement" role="region" aria-label={`Lettres du compte ${compte}`}>
		<table class="table-edition">
			<caption>Lettres du compte {compte}</caption>
			<thead>
				<tr>
					<th scope="col">Lettre</th>
					<th scope="col">Date</th>
					<th scope="col">Origine</th>
					<th scope="col">État</th>
					<th scope="col">Liens</th>
					{#if peutRompre}<th scope="col">Action</th>{/if}
				</tr>
			</thead>
			<tbody>
				{#each tries as l (l.id)}
					<tr>
						<td class="mono">{l.lettre}</td>
						<td>{afficherDate(l.date, regional)}</td>
						<td>{origine(l.origine)}</td>
						<td>
							{#if l.rupture}
								<span class="badge">Rompu</span> le {afficherDate(l.rupture.date, regional)} :
								<bdi>{l.rupture.motif}</bdi>
							{:else}
								<span class="badge">{l.total ? 'Total' : 'Partiel'}</span>
							{/if}
						</td>
						<td>
							<details>
								<summary>{l.liens.length} {l.liens.length > 1 ? 'liens' : 'lien'}</summary>
								<ul>
									{#each l.liens as k (`${k.debit.ecriture}:${k.debit.position}/${k.credit.ecriture}:${k.credit.position}`)}
										<li>
											{nomLigne(k.debit)} (débit) ↔ {nomLigne(k.credit)} (crédit) :
											{afficherMontant(k.montant, regional)}
											{regional.devise}
										</li>
									{/each}
								</ul>
							</details>
						</td>
						{#if peutRompre}
							<td>
								{#if !l.rupture}
									<button
										type="button"
										class="bouton bouton-secondaire"
										aria-label={`Dé-lettrer la lettre ${l.lettre} du compte ${compte}`}
										onclick={() => ouvrir(l)}
									>
										Dé-lettrer
									</button>
								{/if}
							</td>
						{/if}
					</tr>
				{/each}
			</tbody>
		</table>
	</div>
{/if}

{#if courant}
	<form class="groupe-rupture" onsubmit={confirmer} novalidate aria-label="Dé-lettrage">
		<h3>Dé-lettrer la lettre {courant.lettre} du compte {compte}</h3>
		<p class="aide">
			Le dé-lettrage ajoute une rupture avec son motif ; le lettrage et son historique restent
			consultables, rien n’est supprimé. Les résiduels des lignes sont rétablis par le serveur.
		</p>
		{#if erreur}
			<MessageMetier {erreur} contexte="Le dé-lettrage n’a pas été enregistré." />
		{/if}
		<div class="champ">
			<label for={`motif-rupture-${courant.id}`}>Motif (obligatoire)</label>
			<textarea
				id={`motif-rupture-${courant.id}`}
				rows="3"
				bind:this={champMotif}
				bind:value={motif}
				aria-describedby={`aide-motif-${courant.id}`}
				aria-invalid={motifInvalide}></textarea>
			<span id={`aide-motif-${courant.id}`} class="aide">
				{octets} / {MOTIF_RUPTURE_OCTETS_MAX} octets. Texte libre, conservé avec la rupture ; il n’entre
				pas dans le journal d’audit.
			</span>
			{#if motifInvalide}
				<span class="erreur-champ" role="alert">
					Le motif est obligatoire, de {MOTIF_RUPTURE_OCTETS_MAX} octets au plus, sans caractère de contrôle.
				</span>
			{/if}
		</div>
		<div class="barre-actions">
			<button type="submit" class="bouton" disabled={enCours}>Confirmer le dé-lettrage</button>
			<button type="button" class="bouton bouton-secondaire" disabled={enCours} onclick={fermer}>
				Annuler
			</button>
		</div>
	</form>
{/if}

<style>
	.erreur-champ {
		color: var(--couleur-erreur);
		font-size: var(--taille-petite);
	}

	textarea {
		padding: var(--espace-2) var(--espace-3);
		border: 1px solid var(--couleur-bordure);
		border-radius: var(--rayon);
		background: var(--couleur-fond);
		color: var(--couleur-texte);
		max-width: 32rem;
		font: inherit;
	}

	.groupe-rupture {
		border: 1px solid var(--couleur-separateur);
		border-radius: var(--rayon);
		padding: var(--espace-3) var(--espace-4);
		margin: 0 0 var(--espace-5);
	}
</style>
