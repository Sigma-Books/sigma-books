<script lang="ts">
	import { goto } from '$app/navigation';
	import { resolve } from '$app/paths';
	import AdresseInvalide from '#lib/composants/AdresseInvalide.svelte';
	import LignesLettrables from '#lib/composants/lettrage/LignesLettrables.svelte';
	import MessageErreur from '#lib/composants/MessageErreur.svelte';
	import NavigationDossier from '#lib/composants/NavigationDossier.svelte';
	import { ROLES_SAISIE } from '#lib/contexte-dossier.ts';
	import '#lib/styles/editions.css';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();

	let tiersChoisi = $state('');
	let compteChoisi = $state('');

	async function afficher(nature: 'tiers' | 'compte', id: string): Promise<void> {
		if (!data.contenu?.ok || id === '') return;
		const { cabinet, dossier } = data.contenu.valeur.contexte;
		await goto(resolve(`lettrage/?cabinet=${cabinet}&dossier=${dossier}&${nature}=${id}`));
	}
</script>

<svelte:head>
	<title>Lettrage — Sigma Books</title>
</svelte:head>

{#if data.contenu === null}
	<AdresseInvalide />
{:else if !data.contenu.ok}
	<h1>Lettrage</h1>
	<MessageErreur erreur={data.contenu.erreur} contexte="Le lettrage n’a pas pu être chargé." />
{:else}
	{@const { contexte, valeur } = data.contenu.valeur}
	<h1>Lettrage — {contexte.nomDossier.nom}</h1>
	<NavigationDossier
		cabinet={contexte.cabinet}
		dossier={contexte.dossier}
		actif="lettrage"
		role={contexte.membre.role}
	/>

	<section aria-labelledby="titre-choix">
		<h2 id="titre-choix">Choisir ce qu’on lettre</h2>
		<p class="aide">
			Le lettrage rapproche des lignes <strong>validées</strong> d’un même compte lettrable et d’un même
			tiers. C’est le serveur qui contrôle les conditions, impute les montants et tient les résiduels.
		</p>
		<form
			class="barre-actions"
			onsubmit={(e) => {
				e.preventDefault();
				void afficher('tiers', tiersChoisi);
			}}
		>
			<div class="champ">
				<label for="choix-tiers">Tiers</label>
				<select id="choix-tiers" bind:value={tiersChoisi}>
					<option value="">— Choisir un tiers —</option>
					{#each valeur.tiers as t (t.id)}
						<option value={t.id}>{t.nom}{t.actif ? '' : ' (désactivé)'}</option>
					{/each}
				</select>
			</div>
			<button class="bouton bouton-secondaire" type="submit" disabled={tiersChoisi === ''}>
				Afficher les lignes du tiers
			</button>
		</form>
		<form
			class="barre-actions"
			onsubmit={(e) => {
				e.preventDefault();
				void afficher('compte', compteChoisi);
			}}
		>
			<div class="champ">
				<label for="choix-compte">Compte lettrable (compte d’attente…)</label>
				<select id="choix-compte" bind:value={compteChoisi} aria-describedby="aide-compte">
					<option value="">— Choisir un compte —</option>
					{#each valeur.comptes.filter((c) => c.actif && c.mouvement && c.lettrable) as c (c.id)}
						<option value={c.id}>{c.numero} — {c.intitule}</option>
					{/each}
				</select>
				<span id="aide-compte" class="aide">
					Seuls les comptes que l’API déclare lettrables sont proposés ; le serveur contrôle le
					lettrage.
				</span>
			</div>
			<button class="bouton bouton-secondaire" type="submit" disabled={compteChoisi === ''}>
				Afficher les lignes du compte
			</button>
		</form>
	</section>

	{#if valeur.cible !== null && valeur.lecture !== null}
		{#if !valeur.lecture.ok}
			<MessageErreur
				erreur={valeur.lecture.erreur}
				contexte="Les lignes à lettrer n’ont pas pu être lues."
			/>
		{:else}
			<!-- Un déroulement par cible : le changement de tiers ou de compte repart de zéro. -->
			{#key `${contexte.dossier}/${valeur.cible.nature}/${valeur.cible.id}`}
				<LignesLettrables
					cabinet={contexte.cabinet}
					dossier={contexte.dossier}
					regional={contexte.regional}
					cible={valeur.cible}
					lecture={valeur.lecture.valeur}
					noms={new Map(valeur.tiers.map((t) => [t.id as string, t.nom]))}
					peutLettrer={ROLES_SAISIE.includes(contexte.membre.role)}
				/>
			{/key}
		{/if}
	{/if}
{/if}
