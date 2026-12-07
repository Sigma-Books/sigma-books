<!--
	Dépôt d'un fichier de relevé (CSV) sur un compte de trésorerie. Le fichier part brut ; il n'est
	jamais gardé par l'interface (ni stockage du navigateur, ni adresse, ni console) : seuls son nom
	d'origine et son empreinte partent en paramètres. Le serveur borne la taille pendant la réception
	(413), refuse ce qui n'est pas du texte (415 `type_non_admis`) et lit les lignes avec une limite
	(422 `releve_*`) : ses refus sont affichés tels quels. Un fichier identique déjà déposé n'est pas
	stocké une seconde fois (200 `doublon`) : les dépôts précédents sont renvoyés.
-->
<script lang="ts">
	import { ErreurApi } from '#lib/api/erreurs.ts';
	import { deposerReleve, type DepotReleve, type ResultatDepotReleve } from '#lib/api/releves.ts';
	import type { CompteTresorerie } from '#lib/api/tresorerie.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import MessageMetier from '#lib/composants/MessageMetier.svelte';
	import { dateHeure } from '#lib/instants.ts';
	import type { Regional } from '#lib/regional.ts';
	import '#lib/styles/editions.css';
	import { tick } from 'svelte';
	import TexteReleve from './TexteReleve.svelte';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		comptes: readonly CompteTresorerie[];
		regional: Regional;
		/** Compte présélectionné (adresse `?compte=`). */
		compteInitial?: Uuid | null;
		peutDeposer: boolean;
		/** Dépôt à analyser : le nouveau dépôt, ou le dépôt identique déjà fait. */
		onchoisi: (depot: DepotReleve) => void;
	}

	let {
		cabinet,
		dossier,
		comptes,
		regional,
		compteInitial = null,
		peutDeposer,
		onchoisi
	}: Props = $props();

	// svelte-ignore state_referenced_locally
	let compte = $state<string>(compteInitial ?? comptes[0]?.id ?? '');
	let fichier = $state<File | null>(null);
	let enCours = $state(false);
	let erreur = $state<ErreurApi | null>(null);
	let resultat = $state<ResultatDepotReleve | null>(null);
	let zone = $state<HTMLElement>();
	let saisieFichier = $state<HTMLInputElement>();

	async function deposer(e: SubmitEvent): Promise<void> {
		e.preventDefault();
		erreur = null;
		resultat = null;
		if (enCours || fichier === null || compte === '') return;
		enCours = true;
		try {
			resultat = await deposerReleve(api, cabinet, dossier, compte, fichier);
			const depot = resultat.doublon ? resultat.depots[0] : resultat.depot;
			if (depot !== undefined) onchoisi(depot);
			// Le fichier n'est pas gardé : le champ est vidé dès le dépôt.
			fichier = null;
			if (saisieFichier) saisieFichier.value = '';
		} catch (err) {
			if (!(err instanceof ErreurApi)) throw err;
			erreur = err;
		} finally {
			enCours = false;
		}
		await tick();
		zone?.focus();
	}
</script>

<section aria-labelledby="titre-depot">
	<h2 id="titre-depot">Déposer un relevé</h2>
	<p class="aide">
		Fichier CSV (texte) d’un relevé de banque, de caisse ou de portefeuille. Il est conservé comme
		pièce du dossier (« importé, non certifié »), jamais rendu à l’écran tel quel. La taille et le
		nombre de lignes sont bornés par l’instance : le serveur affiche son refus.
	</p>
	<div bind:this={zone} tabindex="-1" aria-live="polite">
		{#if erreur}
			<MessageMetier
				{erreur}
				contexte={erreur.statut === 415
					? 'Le dépôt a échoué : un relevé est un fichier texte (CSV).'
					: 'Le relevé n’a pas été déposé.'}
			/>
		{/if}
		{#if resultat && !resultat.doublon}
			<div class="message message-succes" role="status">
				<p>
					Relevé déposé le {dateHeure(resultat.depot.depose_le, regional)} ({resultat.depot.taille} octets).
					Choisissez un profil ci-dessous pour l’analyser.
				</p>
			</div>
		{/if}
		{#if resultat && resultat.doublon}
			<div class="message message-avertissement" role="status">
				<p>
					Ce fichier est identique à un fichier déjà déposé : rien n’a été stocké une seconde fois.
					Dépôts précédents :
				</p>
				<ul>
					{#each resultat.depots as d (d.id)}
						<li>
							déposé le {dateHeure(d.depose_le, regional)}{d.ecartee ? ' (écarté)' : ''},
							<TexteReleve texte={d.nom} />
						</li>
					{/each}
				</ul>
			</div>
		{/if}
	</div>
	{#if peutDeposer}
		{#if comptes.length === 0}
			<p>Créez d’abord un compte de trésorerie.</p>
		{:else}
			<form onsubmit={deposer}>
				<div class="grille-filtre">
					<div class="champ">
						<label for="depot-compte">Compte de trésorerie</label>
						<select id="depot-compte" bind:value={compte}>
							{#each comptes as c (c.id)}
								<option value={c.id}>
									{c.nom} ({c.compte.numero}){c.archive ? ' — archivé' : ''}
								</option>
							{/each}
						</select>
					</div>
					<div class="champ">
						<label for="depot-fichier">Fichier du relevé</label>
						<input
							id="depot-fichier"
							type="file"
							accept=".csv,.txt,text/csv,text/plain"
							bind:this={saisieFichier}
							onchange={(e) => (fichier = e.currentTarget.files?.item(0) ?? null)}
						/>
					</div>
				</div>
				<button type="submit" class="bouton" disabled={enCours || fichier === null}>
					Déposer le relevé
				</button>
			</form>
		{/if}
	{/if}
</section>
